import { afterAll, beforeAll, expect, test } from 'bun:test';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import type { Media, Stream } from '@web/lib/types';
import { piecesFor, playsAsIs } from '../src/player/plays';
import { scrubSpeed } from '../src/player/scrub';
import { describe as set } from '../src/tv/device';
import * as storage from '../src/tv/modules/secure-store';
import { avplayEngine } from '../src/tv/video/avplay';
import type { Heard } from '../src/tv/video/engine';
import { pack } from '../tv-web/pack';
import { fakeAVPlay } from './avplay.fake';

const video = (codec: string, more: Partial<Stream> = {}) => ({ id: 1, streamType: 1, codec, width: 1920, height: 1080, displayTitle: codec, ...more }) as Stream;
const audio = (codec: string, id = 2, more: Partial<Stream> = {}) => ({ id, streamType: 2, codec, displayTitle: codec, ...more }) as Stream;
const file = (container: string, ...Stream: Stream[]) => ({ id: 1, container, Part: [{ id: 1, key: '/file', file: '', size: 1, Stream }] }) as Media;
const asIs = (media: Media, ...rest: [Parameters<typeof playsAsIs>[2], Parameters<typeof playsAsIs>[3]?]) => playsAsIs(media, media.Part[0]!.Stream![1], ...rest);

test('televisions take MKV with Dolby sound as it is, and never DTS or TrueHD', () => {
  for (const maker of ['samsung', 'lg'] as const) {
    expect(asIs(file('mkv', video('hevc', { bitDepth: 10 }), audio('eac3')), maker)).toBe(true);
    expect(asIs(file('mkv', video('h264'), audio('ac3')), maker)).toBe(true);
    for (const codec of ['dca', 'truehd', 'flac', 'vorbis', 'opus', 'pcm_s16le']) expect(asIs(file('mkv', video('h264'), audio(codec)), maker)).toBe(false);
    expect(asIs(file('mkv', video('h264', { bitDepth: 10 }), audio('aac')), maker)).toBe(false);
    expect(asIs(file('avi', video('mpeg4'), audio('mp3')), maker)).toBe(false);
    expect(asIs(file('mkv', video('h264'), audio('aac'), audio('ac3', 3)), maker)).toBe(true);
    const chosen = file('mkv', video('h264'), audio('aac'), audio('ac3', 3));
    expect(playsAsIs(chosen, chosen.Part[0]!.Stream![2], maker)).toBe(false);
  }
});

test('what depends on the set is asked of the set', () => {
  const av1 = file('mp4', video('av1'), audio('aac'));
  expect(asIs(av1, 'samsung', { decodes: () => true })).toBe(true);
  expect(asIs(av1, 'samsung', { decodes: () => false })).toBe(false);
  const big = file('mkv', video('hevc', { width: 3840, height: 2160 }), audio('eac3'));
  expect(asIs(big, 'lg', { uhd: true })).toBe(true);
  expect(asIs(big, 'lg', {})).toBe(true);
  expect(asIs(big, 'samsung', { uhd: false })).toBe(false);
  expect(asIs(file('mkv', video('hevc', { width: 2048, height: 858 }), audio('aac')), 'samsung', { uhd: false })).toBe(true);
  expect(asIs(file('mkv', video('vp9', { width: 3840 }), audio('aac')), 'lg', { uhd: true })).toBe(false);
  expect(asIs(file('mkv', video('h264', { width: 3840, frameRate: 60 }), audio('aac')), 'lg', { uhd: true })).toBe(false);
  expect(asIs(file('mp4', video('vp9'), audio('aac')), 'lg')).toBe(false);
  expect(asIs(file('mov', video('hevc'), audio('aac')), 'samsung')).toBe(false);
  const crowded = file('mkv', video('h264'), audio('aac'), ...Array.from({ length: 31 }, (_, n) => ({ id: 10 + n, streamType: 3, codec: 'srt' }) as Stream));
  expect(asIs(crowded, 'samsung', { year: 2020 })).toBe(false);
  expect(asIs(crowded, 'samsung', { year: 2022 })).toBe(true);
});

test('a computer browser asks itself about MKV and H.265', () => {
  const mkv = file('mkv', video('h264'), audio('aac'));
  expect(asIs(mkv, 'browser', { decodes: () => true })).toBe(true);
  expect(asIs(mkv, 'browser', { decodes: () => false })).toBe(false);
  expect(asIs(file('mp4', video('hevc'), audio('aac')), 'browser')).toBe(false);
  expect(asIs(file('mp4', video('h264'), audio('ac3')), 'browser')).toBe(false);
});

test('the server is asked for a stream the set can play', () => {
  expect(piecesFor('samsung', 'h264')).toEqual({ container: 'mpegts', video: 'h264', audio: 'ac3,eac3,aac,mp3' });
  expect(piecesFor('lg', 'hevc')).toEqual({ container: 'mp4', video: 'h264,hevc', audio: 'ac3,eac3,aac,mp3' });
  expect(piecesFor('browser', 'hevc', { decodes: () => false })).toEqual({ container: 'mpegts', video: 'h264', audio: 'aac,mp3' });
  expect(piecesFor('apple', 'h264')).toEqual({ container: 'mpegts', video: 'h264', audio: 'aac,ac3,eac3' });
  expect(piecesFor('android', 'hevc')).toEqual({ container: 'mp4', video: 'h264,hevc', audio: 'aac' });
});

test('the maker and year come from the name the page gives itself', () => {
  expect(set('Mozilla/5.0 (SMART-TV; LINUX; Tizen 5.5) AppleWebKit/537.36 (KHTML, like Gecko) 69.0.3497.106.1/5.5 TV Safari/537.36')).toEqual({ kind: 'samsung', year: 2020, platform: 'Samsung TV', name: 'Samsung TV' });
  expect(set('Mozilla/5.0 (Web0S; Linux/SmartTV) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/68.0.3440.106 Safari/537.36 WebAppManager')).toEqual({ kind: 'lg', year: 2020, platform: 'LG TV', name: 'LG TV' });
  expect(set('Mozilla/5.0 (Macintosh) AppleWebKit/537.36 Chrome/159.0.0.0 Safari/537.36').kind).toBe('browser');
});

test('storage answers even when the set refuses to keep anything', async () => {
  const refuse = () => {
    throw new Error('QuotaExceededError');
  };
  const before = globalThis.localStorage;
  Object.defineProperty(globalThis, 'localStorage', { configurable: true, value: { getItem: refuse, setItem: refuse, removeItem: refuse } });
  expect(storage.getItem('never')).toBeNull();
  storage.setItem('servers', '[]');
  expect(storage.getItem('servers')).toBe('[]');
  await storage.deleteItemAsync('servers');
  expect(await storage.getItemAsync('servers')).toBeNull();
  Object.defineProperty(globalThis, 'localStorage', { configurable: true, value: before });
});

function opened(duration?: number) {
  const fake = fakeAVPlay(duration);
  const said: string[] = [];
  const heard: Heard = {
    ready: () => said.push('ready'),
    stalled: (yes) => said.push(`stalled ${yes}`),
    moved: () => said.push('moved'),
    playing: (yes) => said.push(`playing ${yes}`),
    ended: () => said.push('ended'),
    failed: (message) => said.push(`failed ${message}`),
  };
  const engine = avplayEngine(fake.av, {} as HTMLElement, heard);
  engine.open('http://server/film.mkv', false);
  return { fake, engine, said };
}

test('the fake refuses what Samsung refuses', () => {
  const { av } = fakeAVPlay();
  expect(() => av.play()).toThrow('InvalidStateError');
  expect(() => av.pause()).toThrow('InvalidStateError');
  av.open('a');
  expect(() => av.play()).toThrow('InvalidStateError');
  av.prepareAsync(() => {}, () => {});
  expect(() => av.seekTo(1, () => {}, () => {})).toThrow('InvalidAccessError');
});

test('play pressed while the file is being opened starts it once it is ready', () => {
  const { fake, engine, said } = opened();
  engine.play();
  expect(fake.calls).not.toContain('play');
  fake.answer();
  expect(fake.state()).toBe('PLAYING');
  expect(said).toContain('ready');
  expect(engine.duration()).toBe(600);
  engine.close();
  expect(fake.state()).toBe('NONE');
});

test('jumps wait for each other, and pause during one is done after it', () => {
  const { fake, engine } = opened();
  engine.play();
  fake.answer();
  engine.seek(100);
  engine.seek(200);
  engine.seek(300);
  engine.pause();
  expect(engine.time()).toBe(300);
  fake.answer();
  expect(fake.waitingFor()).toBe('seekTo');
  fake.answer();
  expect(fake.waitingFor()).toBeUndefined();
  expect(fake.calls.filter((call) => call === 'seekTo')).toHaveLength(2);
  expect(fake.state()).toBe('PAUSED');
  expect(engine.time()).toBe(300);
});

test('a jump asked for before the file is ready is made after', () => {
  const { fake, engine } = opened();
  engine.seek(42);
  expect(engine.time()).toBe(42);
  fake.answer();
  expect(fake.waitingFor()).toBe('seekTo');
  fake.answer();
  fake.tell().oncurrentplaytime(43_000);
  expect(engine.time()).toBe(43);
});

test('the app put away and brought back stays where it was, paused', () => {
  const { fake, engine } = opened();
  engine.play();
  fake.answer();
  fake.tell().oncurrentplaytime(90_000);
  engine.away();
  expect(fake.calls).toContain('suspend');
  engine.back();
  expect(fake.waitingFor()).toBe('restoreAsync');
  fake.answer();
  expect(fake.state()).toBe('PAUSED');
  engine.play();
  expect(fake.state()).toBe('PLAYING');
});

test('put away in the middle of a jump, it is suspended once the jump answers', () => {
  const { fake, engine } = opened();
  engine.play();
  fake.answer();
  engine.seek(10);
  engine.away();
  expect(fake.calls).not.toContain('suspend');
  fake.answer();
  expect(fake.calls).toContain('suspend');
});

test('a return the set refuses opens the file again at the same place', () => {
  const { fake, engine } = opened();
  fake.answer();
  engine.seek(30);
  fake.answer();
  engine.away();
  engine.back();
  expect(fake.waitingFor()).toBe('prepareAsync');
  fake.answer();
  expect(fake.waitingFor()).toBe('seekTo');
  expect(engine.time()).toBe(30);
});

test('a refused file is tried once more, then reported', () => {
  const { fake, said } = opened();
  fake.refuse();
  expect(fake.waitingFor()).toBe('prepareAsync');
  fake.refuse();
  expect(said).toContain('failed This file did not play.');
});

test('the end stops the player, and a closed one says nothing more', () => {
  const { fake, engine, said } = opened();
  engine.play();
  fake.answer();
  const listener = fake.tell();
  listener.onstreamcompleted();
  expect(fake.state()).toBe('IDLE');
  expect(said).toContain('ended');
  engine.play();
  engine.close();
  const before = said.length;
  listener.oncurrentplaytime(1);
  listener.onerror('PLAYER_ERROR_UNKNOWN');
  expect(said).toHaveLength(before);
});

const out = mkdtempSync(join(tmpdir(), 'symplex-pack-'));
beforeAll(() => {
  mkdirSync(join(out, 'web'));
  writeFileSync(join(out, 'web', 'index.html'), '<html><head><title>t</title></head><body></body></html>');
});
afterAll(() => rmSync(out, { recursive: true, force: true }));

test('packing makes one folder for each maker, with one version number', () => {
  pack(join(out, 'web'), join(out, 'apps'));
  const read = (path: string) => readFileSync(join(out, 'apps', path), 'utf8');
  expect(read('samsung/index.html')).toContain('<head><script src="$WEBAPIS/webapis/webapis.js"></script>');
  expect(read('lg/index.html')).not.toContain('webapis');
  expect(read('samsung/config.xml')).toContain('<?xml version="1.0"');
  expect(read('samsung/config.xml')).toMatch(/<widget [^>]*version="0\.1\.0"/);
  expect(JSON.parse(read('lg/appinfo.json')).version).toBe('0.1.0');
  expect(() => pack(join(out, 'web'), join(out, 'web', 'apps'))).toThrow('cannot go inside');
});

test('a held key crosses a short film in about 8 s and a long one in about 15 s', () => {
  const across = (length: number) => {
    let at = 10;
    let held = 0;
    for (; at < length - 10; held += 0.11) at += scrubSpeed(held, length) * 0.11;
    return 0.45 + held;
  };
  expect(across(900)).toBeCloseTo(8, 0);
  expect(across(7200)).toBeCloseTo(15, 0);
  expect(across(150)).toBeLessThan(4);
  expect(scrubSpeed(0, 7200)).toBeLessThan(scrubSpeed(2, 7200));
  expect(scrubSpeed(2, 7200)).toBeLessThan(scrubSpeed(4, 7200));
});
