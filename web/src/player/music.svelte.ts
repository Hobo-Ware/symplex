import { get, tellServer, withToken } from '../lib/api';
import { picture, posterOf } from '../lib/look.svelte';
import { report, toast } from '../lib/toast.svelte';
import type { Item } from '../lib/types';

export const music = $state<{ queue: Item[]; at: number; playing: boolean; time: number; duration: number; repeat: 'off' | 'all' | 'one'; shuffled: boolean; volume: number }>({
  queue: [],
  at: 0,
  playing: false,
  time: 0,
  duration: 0,
  repeat: 'off',
  shuffled: false,
  volume: Number(localStorage.getItem('volume') ?? 1),
});

const audio = new Audio();
audio.preload = 'auto';
audio.volume = music.volume;
let original: Item[] = [];
let lastReport = 0;
const newSession = () => Math.random().toString(36).slice(2);
let session = newSession();

const MIME: Record<string, string> = { mp3: 'audio/mpeg', flac: 'audio/flac', aac: 'audio/mp4; codecs="mp4a.40.2"', alac: 'audio/mp4; codecs="alac"', opus: 'audio/ogg; codecs="opus"', vorbis: 'audio/ogg; codecs="vorbis"', pcm: 'audio/wav' };

export const track = () => music.queue[music.at];

function sourceOf(item: Item) {
  const media = item.Media?.[0];
  const part = media?.Part[0];
  const type = MIME[media?.audioCodec ?? ''];
  if (part && type && audio.canPlayType(type)) return withToken(part.key);
  return withToken('/music/:/transcode/universal/start.mp3', { path: item.key, mediaIndex: 0, partIndex: 0, protocol: 'http', directPlay: 0, directStream: 1, session });
}

function tell(state: 'playing' | 'paused' | 'stopped') {
  const now = track();
  if (!now) return;
  lastReport = Date.now();
  const about = session;
  void tellServer({ ratingKey: now.ratingKey, key: now.key, state, time: Math.round(audio.currentTime * 1000), duration: now.duration, playQueueItemID: now.playQueueItemID, 'X-Plex-Session-Identifier': session }).then((reason) => {
    if (!reason || about !== session) return;
    session = newSession();
    audio.pause();
    toast(reason);
  });
}

function describe(now: Item) {
  if (!('mediaSession' in navigator)) return;
  const cover = picture(posterOf(now), 480, 480);
  navigator.mediaSession.metadata = new MediaMetadata({ title: now.title, artist: now.originalTitle ?? now.grandparentTitle, album: now.parentTitle, artwork: cover ? [{ src: cover, sizes: '480x480' }] : [] });
}

async function load(at: number) {
  const next = music.queue[at];
  if (!next) return;
  music.at = at;
  music.time = 0;
  music.duration = (next.duration ?? 0) / 1000;
  audio.src = sourceOf(next);
  describe(next);
  await audio.play().catch((error: DOMException) => {
    if (error.name !== 'AbortError') toast(`${next.title} did not play`, { tone: 'bad' });
  });
}

function mixed(list: Item[]) {
  const out = [...list];
  for (let i = out.length - 1; i > 0; i--) {
    const j = Math.floor(Math.random() * (i + 1));
    [out[i], out[j]] = [out[j]!, out[i]!];
  }
  return out;
}

export function playTracks(list: Item[], at = 0, shuffle = false) {
  original = [...list];
  music.shuffled = shuffle;
  music.queue = shuffle ? mixed(list) : [...list];
  void load(at);
}

export async function playMusic(item: Item, shuffle = false) {
  try {
    if (item.type === 'track') return playTracks([item]);
    const path = item.type === 'playlist' ? `/playlists/${item.ratingKey}/items` : `/library/metadata/${item.ratingKey}/allLeaves`;
    const tracks = (await get(path)).Metadata ?? [];
    if (tracks.length) playTracks(tracks, 0, shuffle);
    else toast('There is nothing to play here yet');
  } catch (error) {
    report(error);
  }
}

export function toggleMusic() {
  if (audio.paused) void audio.play();
  else audio.pause();
}

export function pauseMusic() {
  audio.pause();
}

export function step(direction: 1 | -1) {
  if (direction < 0 && audio.currentTime > 4) return seek(0);
  const next = music.at + direction;
  if (next >= music.queue.length) {
    if (music.repeat === 'all') void load(0);
    else {
      audio.pause();
      tell('stopped');
    }
    return;
  }
  void load(Math.max(0, next));
}

export function seek(seconds: number) {
  audio.currentTime = seconds;
  music.time = seconds;
}

export function setVolume(value: number) {
  music.volume = Math.min(1, Math.max(0, value));
  audio.volume = music.volume;
  localStorage.setItem('volume', String(music.volume));
}

export function toggleShuffle() {
  const now = track();
  music.shuffled = !music.shuffled;
  if (!now) return;
  music.queue = music.shuffled ? [now, ...mixed(original.filter((t) => t !== now))] : [...original];
  music.at = Math.max(0, music.queue.findIndex((t) => t.ratingKey === now.ratingKey));
}

export function cycleRepeat() {
  music.repeat = { off: 'all', all: 'one', one: 'off' }[music.repeat] as typeof music.repeat;
}

export function jump(at: number) {
  void load(at);
}

export function stopMusic() {
  tell('stopped');
  audio.pause();
  audio.removeAttribute('src');
  music.queue = [];
  music.at = 0;
}

audio.addEventListener('timeupdate', () => {
  music.time = audio.currentTime;
  if (Date.now() - lastReport > 10_000 && !audio.paused) tell('playing');
});
audio.addEventListener('durationchange', () => {
  if (Number.isFinite(audio.duration) && audio.duration > 0) music.duration = audio.duration;
});
audio.addEventListener('play', () => {
  music.playing = true;
  tell('playing');
});
audio.addEventListener('pause', () => {
  music.playing = false;
  if (music.queue.length && !audio.ended) tell('paused');
});
audio.addEventListener('error', () => {
  music.playing = false;
});
audio.addEventListener('ended', () => {
  if (music.repeat === 'one') void load(music.at);
  else step(1);
});

if ('mediaSession' in navigator) {
  navigator.mediaSession.setActionHandler('previoustrack', () => step(-1));
  navigator.mediaSession.setActionHandler('nexttrack', () => step(1));
  navigator.mediaSession.setActionHandler('seekto', (details) => details.seekTime !== undefined && seek(details.seekTime));
}
